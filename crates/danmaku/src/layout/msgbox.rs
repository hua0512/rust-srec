//! SuperChat, Guard, and Gift combo aggregation, vector rounded-card generation, and 250ms animations.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::config::{Config, WidthMode};
use crate::escape::escape_ass_text;
use crate::filter::same_gift_sender;
use crate::model::{
    AssEvent, AssEventBody, AssStyle, DanmakuRecord, GuardLevel, MAX_ASS_MS, Pool, RecordPayload,
    duration_to_ass_ms, quantize_ass_ms,
};

/// Duration of MsgBox entry, vertical shift, and exit slide animations in milliseconds.
const ANIM_MS: i64 = 250;

/// Fallback display duration when an event carries a non-positive duration and no override is set.
const FALLBACK_DURATION_MS: i64 = 5_000;

/// Minimum non-overridden card display duration in milliseconds.
const MIN_DURATION_MS: i64 = 1_000;

/// Output of the MsgBox layout and animation engine.
#[derive(Debug, Default)]
pub(crate) struct MsgBoxLayoutOutput {
    /// Emitted ASS `MSG` events.
    pub(crate) events: Vec<AssEvent>,
    /// Number of cards/combos rendered.
    pub(crate) rendered_count: usize,
    /// Number of MsgBox items skipped due to disabled box, blocking, or `gift_min_price`.
    pub(crate) filtered_count: usize,
}

/// Geometry parameters derived once from [`Config`] for MsgBox card rendering.
#[derive(Debug, Clone, Copy)]
struct MsgBoxGeometry {
    bx: i32,
    by: i32,
    width: i32,
    height: i32,
    res_x: i32,
    res_y: i32,
    font_size: i32,
    sub_font_size: i32,
    margin_v: i32,
    radius: i32,
}

impl MsgBoxGeometry {
    fn from_config(config: &Config) -> Self {
        let font_size = i32::try_from(config.msgbox.font_size)
            .unwrap_or(i32::MAX)
            .max(2);
        let sub_font_size = ((font_size as f64 * 0.8) as i32).max(1);
        let margin_v = font_size / 6;
        let radius = font_size / 2;
        let width = i32::try_from(config.msgbox.size.width)
            .unwrap_or(i32::MAX)
            .max(font_size.saturating_add(1));
        let height = i32::try_from(config.msgbox.size.height)
            .unwrap_or(i32::MAX)
            .max(font_size.saturating_add(1));
        Self {
            bx: config.msgbox.pos.x,
            by: config.msgbox.pos.y,
            width,
            height,
            res_x: i32::try_from(config.canvas.resolution.width).unwrap_or(i32::MAX),
            res_y: i32::try_from(config.canvas.resolution.height).unwrap_or(i32::MAX),
            font_size,
            sub_font_size,
            margin_v,
            radius,
        }
    }

    /// Build the outer MsgBox rounded-top `\clip(...)` vector path.
    fn clip_tag(&self) -> String {
        let bx = self.bx;
        let by = self.by;
        let w = self.width;
        let h = self.height;
        let r = self.radius;
        let hr = r / 2;
        format!(
            "\\clip(m {x0} {y_r} b {x0} {y_hr} {x_hr} {y0} {x_r} {y0} l {x_wr} {y0} b {x_whr} {y0} {x_w} {y_hr} {x_w} {y_r} l {x_w} {y_h} l {x0} {y_h})",
            x0 = bx,
            y0 = by,
            y_r = by.saturating_add(r),
            y_hr = by.saturating_add(hr),
            x_hr = bx.saturating_add(hr),
            x_r = bx.saturating_add(r),
            x_wr = bx.saturating_add(w).saturating_sub(r),
            x_whr = bx.saturating_add(w).saturating_sub(hr),
            x_w = bx.saturating_add(w),
            y_h = by.saturating_add(h),
        )
    }

    /// Compute the off-screen entry/exit anchor for a card currently at vertical position `y`.
    fn offscreen_pos(&self, y: i32) -> (i32, i32) {
        if self.bx.saturating_add(self.width) < self.res_x / 2 {
            (self.bx.saturating_sub(self.width), y)
        } else if self.bx > self.res_x / 2 {
            (self.bx.saturating_add(self.width), y)
        } else if self.by.saturating_add(self.height) < self.res_y / 2 {
            (self.bx.saturating_sub(self.width), y)
        } else {
            (self.bx, self.by.saturating_add(self.height))
        }
    }

    /// Return `true` when the card exits vertically toward `by + H` rather than horizontally.
    fn is_vertical_exit(&self) -> bool {
        !(self.bx + self.width < self.res_x / 2
            || self.bx > self.res_x / 2
            || self.by + self.height < self.res_y / 2)
    }
}

/// A single contiguous time segment of a card's screen trajectory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MotionSegment {
    start_ms: i64,
    end_ms: i64,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    is_entry_or_exit: bool,
}

impl MotionSegment {
    fn is_static(&self) -> bool {
        self.x1 == self.x2 && self.y1 == self.y2
    }

    /// Linearly interpolate screen coordinates at `t_ms` within `[start_ms, end_ms]`.
    fn interpolate(&self, t_ms: i64) -> (i32, i32) {
        if self.is_static() || t_ms <= self.start_ms || self.end_ms <= self.start_ms {
            return (self.x1, self.y1);
        }
        if t_ms >= self.end_ms {
            return (self.x2, self.y2);
        }
        let frac = (t_ms - self.start_ms) as f64 / (self.end_ms - self.start_ms) as f64;
        let x = (self.x1 as f64 + (self.x2 - self.x1) as f64 * frac).round() as i32;
        let y = (self.y1 as f64 + (self.y2 - self.y1) as f64 * frac).round() as i32;
        (x, y)
    }
}

/// Kind-specific pre-escaped rendering payload for a MsgBox card.
#[derive(Debug)]
enum CardKind {
    SuperChat {
        user_escaped: String,
        body_wrapped_escaped: String,
        price_milli: i64,
        top_h: i32,
        btm_h: i32,
    },
    Guard {
        user_escaped: String,
        name_escaped: String,
        level: GuardLevel,
        box_h: i32,
    },
    Gift {
        uid: Option<u64>,
        raw_user_name: String,
        raw_gift_name: String,
        user_escaped: String,
        gift_escaped: String,
        total_count: u32,
        total_price_milli: i64,
        /// Ordered `(step_start_ms, cumulative_count)` updates for active gift combos.
        combo_steps: Vec<(i64, u32)>,
    },
}

/// Animated state machine for one rendered MsgBox card.
#[derive(Debug)]
struct CardState {
    kind: CardKind,
    box_h: i32,
    slot_h: i32,
    end_ms: i64,
    target_y: i32,
    state_start_ms: i64,
    anim_end_ms: Option<i64>,
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
    is_entry_or_exit: bool,
    segments: Vec<MotionSegment>,
}

impl CardState {
    fn new(
        kind: CardKind,
        box_h: i32,
        slot_h: i32,
        start_ms: i64,
        end_ms: i64,
        geom: &MsgBoxGeometry,
    ) -> Self {
        let target_y = geom.by.saturating_add(geom.height).saturating_sub(slot_h);
        let (entry_x, entry_y) = geom.offscreen_pos(target_y);
        let anim_end = start_ms.saturating_add(ANIM_MS).min(MAX_ASS_MS);
        Self {
            kind,
            box_h,
            slot_h,
            end_ms,
            target_y,
            state_start_ms: start_ms,
            anim_end_ms: Some(anim_end),
            start_x: entry_x,
            start_y: entry_y,
            end_x: geom.bx,
            end_y: target_y,
            is_entry_or_exit: true,
            segments: Vec::new(),
        }
    }

    /// Flush trajectory segments up to `t_ms` and return the card's current `(x, y)` at `t_ms`.
    fn advance_to(&mut self, t_ms: i64) -> (i32, i32) {
        if let Some(ae) = self.anim_end_ms {
            if t_ms <= self.state_start_ms {
                return (self.start_x, self.start_y);
            }
            if t_ms < ae {
                let seg = MotionSegment {
                    start_ms: self.state_start_ms,
                    end_ms: ae,
                    x1: self.start_x,
                    y1: self.start_y,
                    x2: self.end_x,
                    y2: self.end_y,
                    is_entry_or_exit: self.is_entry_or_exit,
                };
                let (ix, iy) = seg.interpolate(t_ms);
                self.segments.push(MotionSegment {
                    start_ms: self.state_start_ms,
                    end_ms: t_ms,
                    x1: self.start_x,
                    y1: self.start_y,
                    x2: ix,
                    y2: iy,
                    is_entry_or_exit: self.is_entry_or_exit,
                });
                self.state_start_ms = t_ms;
                self.anim_end_ms = None;
                self.start_x = ix;
                self.start_y = iy;
                self.end_x = ix;
                self.end_y = iy;
                self.is_entry_or_exit = false;
                return (ix, iy);
            }

            if ae > self.state_start_ms {
                self.segments.push(MotionSegment {
                    start_ms: self.state_start_ms,
                    end_ms: ae,
                    x1: self.start_x,
                    y1: self.start_y,
                    x2: self.end_x,
                    y2: self.end_y,
                    is_entry_or_exit: self.is_entry_or_exit,
                });
            }
            if t_ms > ae {
                self.segments.push(MotionSegment {
                    start_ms: ae,
                    end_ms: t_ms,
                    x1: self.end_x,
                    y1: self.end_y,
                    x2: self.end_x,
                    y2: self.end_y,
                    is_entry_or_exit: false,
                });
            }
            self.state_start_ms = t_ms;
            self.anim_end_ms = None;
            self.start_x = self.end_x;
            self.start_y = self.end_y;
            self.is_entry_or_exit = false;
            (self.end_x, self.end_y)
        } else {
            if t_ms > self.state_start_ms {
                self.segments.push(MotionSegment {
                    start_ms: self.state_start_ms,
                    end_ms: t_ms,
                    x1: self.end_x,
                    y1: self.end_y,
                    x2: self.end_x,
                    y2: self.end_y,
                    is_entry_or_exit: false,
                });
                self.state_start_ms = t_ms;
            }
            (self.end_x, self.end_y)
        }
    }

    /// Shift this card to a new resting `new_target_y` starting at `t_ms`.
    fn shift_to(&mut self, t_ms: i64, new_target_y: i32, geom: &MsgBoxGeometry) {
        self.target_y = new_target_y;
        // If another card arrived at the exact same start timestamp before this card emitted any segment,
        // update its entry start/end Y directly so it enters cleanly at the shifted slot.
        if t_ms == self.state_start_ms
            && self.segments.is_empty()
            && self.is_entry_or_exit
            && self.anim_end_ms.is_some()
        {
            let (entry_x, entry_y) = geom.offscreen_pos(new_target_y);
            self.start_x = entry_x;
            self.start_y = entry_y;
            self.end_x = geom.bx;
            self.end_y = new_target_y;
            return;
        }

        let (cx, cy) = self.advance_to(t_ms);
        if cx == geom.bx && cy == new_target_y {
            self.state_start_ms = t_ms;
            self.anim_end_ms = None;
            self.start_x = cx;
            self.start_y = cy;
            self.end_x = cx;
            self.end_y = cy;
            self.is_entry_or_exit = false;
            return;
        }
        self.state_start_ms = t_ms;
        self.anim_end_ms = Some(t_ms.saturating_add(ANIM_MS).min(MAX_ASS_MS));
        self.start_x = cx;
        self.start_y = cy;
        self.end_x = geom.bx;
        self.end_y = new_target_y;
        self.is_entry_or_exit = cx != geom.bx;
    }

    /// Expire this card at `t_end` and append its 250ms exit slide.
    fn expire_at(&mut self, t_end: i64, geom: &MsgBoxGeometry) {
        let (cx, cy) = self.advance_to(t_end);
        // A card already completely scrolled above the top edge does not re-enter the viewport to exit.
        if cy + self.slot_h < geom.by && geom.is_vertical_exit() {
            return;
        }
        let exit_end = t_end.saturating_add(ANIM_MS).min(MAX_ASS_MS);
        if exit_end <= t_end {
            return;
        }
        let (exit_x, exit_y) = geom.offscreen_pos(cy);
        self.segments.push(MotionSegment {
            start_ms: t_end,
            end_ms: exit_end,
            x1: cx,
            y1: cy,
            x2: exit_x,
            y2: exit_y,
            is_entry_or_exit: true,
        });
    }
}

/// Lay out and animate all `SuperChat`, `Gift`, and `Guard` items in `pool`.
pub(crate) fn layout_msgbox(pool: &Pool, config: &Config) -> MsgBoxLayoutOutput {
    if !config.msgbox.enabled {
        let filtered_count = pool.items.iter().filter(|item| item.is_msgbox()).count();
        return MsgBoxLayoutOutput {
            events: Vec::new(),
            rendered_count: 0,
            filtered_count,
        };
    }

    let geom = MsgBoxGeometry::from_config(config);
    let min_price_milli = (config.msgbox.gift_min_price * 1000.0).round() as i64;
    let override_ms = config
        .msgbox
        .duration_override
        .map_or(0, duration_to_ass_ms);

    let mut msgbox_indices: Vec<usize> = pool
        .items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| item.is_msgbox().then_some(idx))
        .collect();
    msgbox_indices.sort_by_key(|&idx| {
        let item = &pool.items[idx];
        (item.time_ms, item.seq)
    });

    let mut filtered_count = 0usize;
    let mut cards: Vec<CardState> = Vec::new();
    // Active cards ordered from newest (index 0, bottom of stack) to oldest (top of stack).
    let mut active: Vec<usize> = Vec::new();

    for idx in msgbox_indices {
        let item = &pool.items[idx];
        let Some(price_milli) = msgbox_price_milli(item) else {
            continue;
        };
        if item.is_blocked() || (price_milli >= 0 && price_milli < min_price_milli) {
            filtered_count += 1;
            continue;
        }

        let now_ms = quantize_ass_ms(item.time_ms);

        // Expire cards strictly finished before `now_ms` first so gifts at `now_ms == card.end_ms`
        // can still extend an active combo.
        expire_cards(&mut cards, &mut active, now_ms, false, &geom);

        if let RecordPayload::Gift(gift) = item.payload {
            let duration_ms = resolve_duration_ms(gift.duration_ms, override_ms);
            let raw_user = pool.arena.get(item.user_name);
            let raw_gift = pool.arena.get(gift.name);
            let new_end_ms = now_ms.saturating_add(duration_ms).min(MAX_ASS_MS);

            if let Some(&card_idx) = active.iter().find(|&&c_idx| match &cards[c_idx].kind {
                CardKind::Gift {
                    uid,
                    raw_user_name,
                    raw_gift_name,
                    ..
                } => {
                    cards[c_idx].end_ms >= now_ms
                        && same_gift_sender(*uid, raw_user_name, item.user_uid, raw_user)
                        && raw_gift_name == raw_gift
                }
                _ => false,
            }) {
                let card = &mut cards[card_idx];
                card.end_ms = card.end_ms.max(new_end_ms);
                if let CardKind::Gift {
                    total_count,
                    total_price_milli,
                    combo_steps,
                    ..
                } = &mut card.kind
                {
                    *total_count = total_count.saturating_add(gift.count.max(1));
                    *total_price_milli = total_price_milli.saturating_add(gift.price_milli);
                    if let Some(last) = combo_steps.last_mut()
                        && last.0 == now_ms
                    {
                        last.1 = *total_count;
                    } else {
                        combo_steps.push((now_ms, *total_count));
                    }
                }
                continue;
            }
        }

        // Expire any cards ending exactly at `now_ms` before inserting a brand-new card.
        expire_cards(&mut cards, &mut active, now_ms, true, &geom);

        let Some(new_card) = build_card(item, pool, config, &geom, now_ms, override_ms) else {
            continue;
        };

        let new_slot_h = new_card.slot_h;
        for &existing_idx in &active {
            let shifted_y = cards[existing_idx].target_y - new_slot_h;
            cards[existing_idx].shift_to(now_ms, shifted_y, &geom);
        }

        let card_idx = cards.len();
        cards.push(new_card);
        active.insert(0, card_idx);
    }

    // Drain all remaining active cards in chronological expiry order.
    expire_cards(&mut cards, &mut active, i64::MAX, true, &geom);

    let clip_tag = geom.clip_tag();
    let mut events = Vec::new();
    for card in &cards {
        emit_card_events(card, &geom, &clip_tag, &mut events);
    }

    MsgBoxLayoutOutput {
        events,
        rendered_count: cards.len(),
        filtered_count,
    }
}

/// Expire active cards whose `end_ms` is `< cutoff_ms` (or `<= cutoff_ms` when `inclusive`).
fn expire_cards(
    cards: &mut [CardState],
    active: &mut Vec<usize>,
    cutoff_ms: i64,
    inclusive: bool,
    geom: &MsgBoxGeometry,
) {
    loop {
        let next_end = active
            .iter()
            .map(|&idx| cards[idx].end_ms)
            .filter(|&end_ms| {
                if inclusive {
                    end_ms <= cutoff_ms
                } else {
                    end_ms < cutoff_ms
                }
            })
            .min();

        let Some(t_exp) = next_end else {
            break;
        };

        let mut remaining = Vec::with_capacity(active.len());
        for &idx in active.iter() {
            if cards[idx].end_ms == t_exp {
                cards[idx].expire_at(t_exp, geom);
            } else {
                remaining.push(idx);
            }
        }
        *active = remaining;

        // Recompute resting Y for surviving cards from newest (bottom) to oldest (top).
        let mut cumulative_h = 0i32;
        for &idx in active.iter() {
            cumulative_h += cards[idx].slot_h;
            let new_y = geom.by + geom.height - cumulative_h;
            if cards[idx].target_y != new_y {
                cards[idx].shift_to(t_exp, new_y, geom);
            }
        }
    }
}

fn msgbox_price_milli(item: &DanmakuRecord) -> Option<i64> {
    match item.payload {
        RecordPayload::SuperChat(sc) => Some(sc.price_milli),
        RecordPayload::Gift(gift) => Some(gift.price_milli),
        RecordPayload::Guard(guard) => Some(guard.price_milli),
        _ => None,
    }
}

fn resolve_duration_ms(event_duration_ms: i64, override_ms: i64) -> i64 {
    if override_ms >= 10 {
        override_ms
    } else if event_duration_ms <= 0 {
        FALLBACK_DURATION_MS
    } else {
        quantize_ass_ms(event_duration_ms).max(MIN_DURATION_MS)
    }
}

fn build_card(
    item: &DanmakuRecord,
    pool: &Pool,
    config: &Config,
    geom: &MsgBoxGeometry,
    start_ms: i64,
    override_ms: i64,
) -> Option<CardState> {
    let escape_spaces = config.output.escape_spaces_as_hard;
    let raw_user = pool.arena.get(item.user_name);
    let user_escaped = escape_ass_text(raw_user, escape_spaces);

    match item.payload {
        RecordPayload::SuperChat(sc) => {
            let duration_ms = resolve_duration_ms(sc.duration_ms, override_ms);
            let end_ms = start_ms.saturating_add(duration_ms).min(MAX_ASS_MS);
            let raw_body = pool.arena.get(item.text);
            let max_line_w = (geom.width - geom.radius).max(geom.font_size) as f64;
            let lines = wrap_superchat_text(
                raw_body,
                max_line_w,
                geom.font_size,
                config.scroll.width_mode,
            );
            let line_count = lines.len().max(1) as i32;
            let body_wrapped_escaped = lines
                .iter()
                .map(|line| escape_ass_text(line, escape_spaces))
                .collect::<Vec<_>>()
                .join("\\N");

            let f = geom.font_size as f64;
            let top_h = (f + f * 0.8 + geom.radius as f64 / 2.0) as i32;
            let btm_h = line_count * geom.font_size + geom.radius / 2;
            let box_h = top_h + btm_h;
            let slot_h = box_h + geom.margin_v;

            Some(CardState::new(
                CardKind::SuperChat {
                    user_escaped,
                    body_wrapped_escaped,
                    price_milli: sc.price_milli,
                    top_h,
                    btm_h,
                },
                box_h,
                slot_h,
                start_ms,
                end_ms,
                geom,
            ))
        }
        RecordPayload::Guard(guard) => {
            let duration_ms = resolve_duration_ms(guard.duration_ms, override_ms);
            let end_ms = start_ms.saturating_add(duration_ms).min(MAX_ASS_MS);
            let raw_name = pool.arena.get(guard.name);
            let effective_name = if raw_name.is_empty() {
                guard.level.default_title()
            } else {
                raw_name
            };
            let name_escaped = escape_ass_text(effective_name, escape_spaces);

            let f = geom.font_size as f64;
            let box_h = (f + f * 0.8 + geom.radius as f64) as i32;
            let slot_h = box_h + geom.margin_v;

            Some(CardState::new(
                CardKind::Guard {
                    user_escaped,
                    name_escaped,
                    level: guard.level,
                    box_h,
                },
                box_h,
                slot_h,
                start_ms,
                end_ms,
                geom,
            ))
        }
        RecordPayload::Gift(gift) => {
            let duration_ms = resolve_duration_ms(gift.duration_ms, override_ms);
            let end_ms = start_ms.saturating_add(duration_ms).min(MAX_ASS_MS);
            let raw_gift = pool.arena.get(gift.name);
            let gift_escaped = escape_ass_text(raw_gift, escape_spaces);
            let count = gift.count.max(1);
            let box_h = geom.font_size;
            let slot_h = box_h + geom.margin_v;

            Some(CardState::new(
                CardKind::Gift {
                    uid: item.user_uid,
                    raw_user_name: raw_user.to_string(),
                    raw_gift_name: raw_gift.to_string(),
                    user_escaped,
                    gift_escaped,
                    total_count: count,
                    total_price_milli: gift.price_milli,
                    combo_steps: vec![(start_ms, count)],
                },
                box_h,
                slot_h,
                start_ms,
                end_ms,
                geom,
            ))
        }
        _ => None,
    }
}

/// Estimate the rendered width of one Unicode grapheme cluster for SuperChat line wrapping.
fn estimate_grapheme_width(grapheme: &str, font_size: i32, width_mode: WidthMode) -> f64 {
    let f = font_size as f64;
    match width_mode {
        WidthMode::LegacyCompat => {
            let uw = UnicodeWidthStr::width(grapheme);
            if uw >= 2 { f } else { f / 1.2 }
        }
        WidthMode::Proportional => {
            let bytes = grapheme.as_bytes();
            if bytes.len() == 1 {
                match bytes[0] {
                    b'i' | b'l' | b'I' | b'1' | b'.' | b',' | b':' | b';' | b'!' | b'\'' | b'|'
                    | b' ' => f * 0.4,
                    b'm' | b'w' | b'M' | b'W' | b'@' | b'%' | b'#' => f / 1.2,
                    b'A'..=b'Z' => f * 0.68,
                    _ => f * 0.56,
                }
            } else {
                match UnicodeWidthStr::width(grapheme) {
                    0 => 0.0,
                    1 => f * 0.6,
                    _ => f,
                }
            }
        }
    }
}

/// Wrap UTF-8 SuperChat body text into lines that fit within `max_line_w`.
fn wrap_superchat_text(
    text: &str,
    max_line_w: f64,
    font_size: i32,
    width_mode: WidthMode,
) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }

    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();

    for paragraph in normalized.split('\n') {
        if paragraph.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_w = 0.0f64;

        for grapheme in paragraph.graphemes(true) {
            let gw = estimate_grapheme_width(grapheme, font_size, width_mode);
            if !current.is_empty() && current_w + gw > max_line_w {
                out.push(std::mem::take(&mut current));
                current_w = 0.0;
            }
            current.push_str(grapheme);
            current_w += gw;
        }
        if !current.is_empty() {
            out.push(current);
        }
    }

    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Filter invisible scrolled-off segments and coalesce adjacent static segments with identical `(x, y, clip)`.
fn prepare_visible_segments(card: &CardState, geom: &MsgBoxGeometry) -> Vec<(MotionSegment, bool)> {
    let mut prepared: Vec<(MotionSegment, bool)> = Vec::with_capacity(card.segments.len());

    for &seg in &card.segments {
        if seg.end_ms <= seg.start_ms {
            continue;
        }
        // Drop segments completely scrolled above the top boundary `by`.
        if seg.y1 + card.slot_h < geom.by && seg.y2 + card.slot_h < geom.by {
            continue;
        }

        let needs_clip = seg.is_entry_or_exit
            || seg.x1 != geom.bx
            || seg.x2 != geom.bx
            || seg.y1 < geom.by + geom.radius
            || seg.y2 < geom.by + geom.radius
            || seg.y1 + card.box_h > geom.by + geom.height
            || seg.y2 + card.box_h > geom.by + geom.height;

        if let Some((prev, prev_clip)) = prepared.last_mut()
            && prev.is_static()
            && seg.is_static()
            && prev.end_ms == seg.start_ms
            && prev.x1 == seg.x1
            && prev.y1 == seg.y1
            && *prev_clip == needs_clip
        {
            prev.end_ms = seg.end_ms;
            continue;
        }

        prepared.push((seg, needs_clip));
    }

    prepared
}

/// Split visible segments at gift combo step timestamps, interpolating coordinates mid-slide.
fn split_gift_segments(
    segments: &[(MotionSegment, bool)],
    combo_steps: &[(i64, u32)],
) -> Vec<(MotionSegment, bool, u32)> {
    let initial_count = combo_steps.first().map_or(1, |s| s.1);
    let mut out: Vec<(MotionSegment, bool, u32)> = Vec::with_capacity(segments.len());

    for &(seg, needs_clip) in segments {
        let mut cursor_ms = seg.start_ms;
        let mut cursor_pos = (seg.x1, seg.y1);

        for &(step_ms, _) in combo_steps {
            if step_ms <= cursor_ms || step_ms >= seg.end_ms {
                continue;
            }
            let mid_pos = seg.interpolate(step_ms);
            let count = count_at(combo_steps, cursor_ms, initial_count);
            push_or_coalesce_gift_segment(
                &mut out,
                MotionSegment {
                    start_ms: cursor_ms,
                    end_ms: step_ms,
                    x1: cursor_pos.0,
                    y1: cursor_pos.1,
                    x2: mid_pos.0,
                    y2: mid_pos.1,
                    is_entry_or_exit: seg.is_entry_or_exit,
                },
                needs_clip,
                count,
            );
            cursor_ms = step_ms;
            cursor_pos = mid_pos;
        }

        let count = count_at(combo_steps, cursor_ms, initial_count);
        push_or_coalesce_gift_segment(
            &mut out,
            MotionSegment {
                start_ms: cursor_ms,
                end_ms: seg.end_ms,
                x1: cursor_pos.0,
                y1: cursor_pos.1,
                x2: seg.x2,
                y2: seg.y2,
                is_entry_or_exit: seg.is_entry_or_exit,
            },
            needs_clip,
            count,
        );
    }

    out
}

fn count_at(combo_steps: &[(i64, u32)], t_ms: i64, fallback: u32) -> u32 {
    let mut active = fallback;
    for &(step_ms, count) in combo_steps {
        if step_ms <= t_ms {
            active = count;
        } else {
            break;
        }
    }
    active
}

fn push_or_coalesce_gift_segment(
    out: &mut Vec<(MotionSegment, bool, u32)>,
    seg: MotionSegment,
    needs_clip: bool,
    count: u32,
) {
    if seg.end_ms <= seg.start_ms {
        return;
    }
    if let Some((prev, prev_clip, prev_count)) = out.last_mut()
        && prev.is_static()
        && seg.is_static()
        && prev.end_ms == seg.start_ms
        && prev.x1 == seg.x1
        && prev.y1 == seg.y1
        && *prev_clip == needs_clip
        && *prev_count == count
    {
        prev.end_ms = seg.end_ms;
        return;
    }
    out.push((seg, needs_clip, count));
}

fn format_motion_tag(seg: MotionSegment, dx: i32, dy: i32) -> String {
    let x1 = seg.x1 + dx;
    let y1 = seg.y1 + dy;
    let x2 = seg.x2 + dx;
    let y2 = seg.y2 + dy;
    if x1 == x2 && y1 == y2 {
        format!("\\pos({x1},{y1})")
    } else {
        format!("\\move({x1},{y1},{x2},{y2})")
    }
}

fn superchat_colors(price_milli: i64) -> (&'static str, &'static str, &'static str) {
    if price_milli >= 2_000_000 {
        ("&HD8D8FF", "&H321AAB", "&H1B0E5E")
    } else if price_milli >= 1_000_000 {
        ("&HE4E7FF", "&H4D4DE5", "&H333398")
    } else if price_milli >= 500_000 {
        ("&HD2EAFF", "&H4394E0", "&H2C6193")
    } else if price_milli >= 100_000 {
        ("&HC5F1FF", "&H2BB5E2", "&H1C7795")
    } else if price_milli >= 50_000 {
        ("&HFDFFDB", "&H9E7D42", "&H514022")
    } else {
        ("&HFFF5ED", "&HB2602A", "&H653617")
    }
}

/// By level, because discounts put the price of one level in the range of another.
fn guard_colors(level: GuardLevel) -> (&'static str, &'static str) {
    match level {
        GuardLevel::Governor => ("&HE5E5FF", "&H0F0F75"),
        GuardLevel::Admiral => ("&HCAF9F8", "&H1A8B87"),
        GuardLevel::Captain | GuardLevel::Other(_) => ("&HFCE8D8", "&H8A3619"),
    }
}

/// Top-rounded vector rectangle (`width x height`, corner radius `r`).
fn top_rounded_box_path(w: i32, h: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m 0 {r} b 0 {hr} {hr} 0 {r} 0 l {wr} 0 b {whr} 0 {w} {hr} {w} {r} l {w} {h} l 0 {h}",
        wr = w - r,
        whr = w - hr,
    )
}

/// Bottom-rounded vector rectangle (`width x height`, corner radius `r`).
fn bottom_rounded_box_path(w: i32, h: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m 0 0 l {w} 0 l {w} {h_r} b {w} {h_hr} {whr} {h} {wr} {h} l {r} {h} b {hr} {h} 0 {h_hr} 0 {h_r}",
        wr = w - r,
        whr = w - hr,
        h_r = h - r,
        h_hr = h - hr,
    )
}

/// Four-corner rounded vector rectangle (`width x height`, corner radius `r`).
fn four_corner_rounded_box_path(w: i32, h: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m 0 {r} b 0 {hr} {hr} 0 {r} 0 l {wr} 0 b {whr} 0 {w} {hr} {w} {r} l {w} {h_r} b {w} {h_hr} {whr} {h} {wr} {h} l {r} {h} b {hr} {h} 0 {h_hr} 0 {h_r}",
        wr = w - r,
        whr = w - hr,
        h_r = h - r,
        h_hr = h - hr,
    )
}

fn emit_card_events(
    card: &CardState,
    geom: &MsgBoxGeometry,
    clip_tag: &str,
    events: &mut Vec<AssEvent>,
) {
    let segments = prepare_visible_segments(card, geom);
    if segments.is_empty() {
        return;
    }

    let r = geom.radius;
    let pad_x = r / 2;
    let pad_y = r / 3;

    match &card.kind {
        CardKind::SuperChat {
            user_escaped,
            body_wrapped_escaped,
            price_milli,
            top_h,
            btm_h,
        } => {
            let (top_color, btm_color, user_color) = superchat_colors(*price_milli);
            let top_path = top_rounded_box_path(geom.width, *top_h, r);
            let btm_path = bottom_rounded_box_path(geom.width, *btm_h, r);
            let price_yuan = *price_milli / 1000;

            for &(seg, needs_clip) in &segments {
                let clip = if needs_clip { clip_tag } else { "" };

                // Layer 0: top rounded header background
                events.push(AssEvent {
                    is_comment: false,
                    layer: 0,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\p1\\c{top_color}\\bord0\\shad0}}{top_path}",
                        m = format_motion_tag(seg, 0, 0),
                    )),
                });

                // Layer 0: bottom rounded body background
                events.push(AssEvent {
                    is_comment: false,
                    layer: 0,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\p1\\c{btm_color}\\bord0\\shad0}}{btm_path}",
                        m = format_motion_tag(seg, 0, *top_h),
                    )),
                });

                // Layer 1: bold username
                events.push(AssEvent {
                    is_comment: false,
                    layer: 1,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\c{user_color}\\b1\\bord0\\shad0}}{user_escaped}",
                        m = format_motion_tag(seg, pad_x, pad_y),
                    )),
                });

                // Layer 1: price subtitle
                events.push(AssEvent {
                    is_comment: false,
                    layer: 1,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\c&H313131\\fs{sub_fs}\\bord0\\shad0}}SuperChat CNY {price_yuan}",
                        m = format_motion_tag(seg, pad_x, geom.font_size + pad_y),
                        sub_fs = geom.sub_font_size,
                    )),
                });

                // Layer 1: wrapped body text
                events.push(AssEvent {
                    is_comment: false,
                    layer: 1,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\c&HFFFFFF\\bord0\\shad0}}{body_wrapped_escaped}",
                        m = format_motion_tag(seg, pad_x, *top_h),
                    )),
                });
            }
        }
        CardKind::Guard {
            user_escaped,
            name_escaped,
            level,
            box_h,
        } => {
            let (box_color, user_color) = guard_colors(*level);
            let box_path = four_corner_rounded_box_path(geom.width, *box_h, r);

            for &(seg, needs_clip) in &segments {
                let clip = if needs_clip { clip_tag } else { "" };

                // Layer 0: 4-corner rounded guard box
                events.push(AssEvent {
                    is_comment: false,
                    layer: 0,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\p1\\c{box_color}\\bord0\\shad0}}{box_path}",
                        m = format_motion_tag(seg, 0, 0),
                    )),
                });

                // Layer 1: bold username
                events.push(AssEvent {
                    is_comment: false,
                    layer: 1,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\c{user_color}\\b1\\bord0\\shad0}}{user_escaped}",
                        m = format_motion_tag(seg, pad_x, pad_y),
                    )),
                });

                // Layer 1: welcome subtitle
                events.push(AssEvent {
                    is_comment: false,
                    layer: 1,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}\\c&H313131\\fs{sub_fs}\\bord0\\shad0}}Welcome new {name_escaped}!",
                        m = format_motion_tag(seg, pad_x, geom.font_size + pad_y),
                        sub_fs = geom.sub_font_size,
                    )),
                });
            }
        }
        CardKind::Gift {
            user_escaped,
            gift_escaped,
            combo_steps,
            ..
        } => {
            let split = split_gift_segments(&segments, combo_steps);
            for (seg, needs_clip, count) in split {
                let clip = if needs_clip { clip_tag } else { "" };
                events.push(AssEvent {
                    is_comment: false,
                    layer: 0,
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    style: AssStyle::Msg,
                    body: AssEventBody::Raw(format!(
                        "{{{m}{clip}}}{{\\c&HBCACF7\\b1}}{user_escaped}: {{\\c&HFFFFFF\\b0}}{gift_escaped} x{count}",
                        m = format_motion_tag(seg, 0, 0),
                    )),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        BASELINE_FONT_SIZE, BlockReasons, GiftRecord, GuardRecord, SuperChat, TextSpan, WHITE_RGB,
    };

    fn raw_body(ev: &AssEvent) -> &str {
        match &ev.body {
            AssEventBody::Raw(s) => s.as_str(),
            _ => panic!("expected Raw MsgBox body"),
        }
    }

    fn push_sc(
        pool: &mut Pool,
        time_ms: i64,
        user: &str,
        text: &str,
        price_milli: i64,
        duration_ms: i64,
    ) {
        let user_span = pool.arena.intern(user).unwrap();
        let text_span = pool.arena.intern(text).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: user_span,
            text: text_span,
            payload: RecordPayload::SuperChat(SuperChat {
                price_milli,
                duration_ms,
            }),
        })
        .unwrap();
    }

    fn push_guard(
        pool: &mut Pool,
        time_ms: i64,
        user: &str,
        name: &str,
        level: GuardLevel,
        price_milli: i64,
        duration_ms: i64,
    ) {
        let user_span = pool.arena.intern(user).unwrap();
        let name_span = pool.arena.intern(name).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: user_span,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Guard(GuardRecord {
                name: name_span,
                level,
                count: 1,
                price_milli,
                duration_ms,
            }),
        })
        .unwrap();
    }

    fn push_gift(
        pool: &mut Pool,
        time_ms: i64,
        uid: Option<u64>,
        user: &str,
        gift_name: &str,
        count: u32,
        price_milli: i64,
    ) {
        let user_span = pool.arena.intern(user).unwrap();
        let gift_span = pool.arena.intern(gift_name).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: uid,
            user_id_raw: TextSpan::EMPTY,
            user_name: user_span,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Gift(GiftRecord {
                name: gift_span,
                count,
                price_milli,
                duration_ms: 5_000,
            }),
        })
        .unwrap();
    }

    #[test]
    fn superchat_and_guard_cards_render_tiers_wrapping_and_escape_injection() {
        let tiers = [
            (30_000, "&HFFF5ED", "&HB2602A", "&H653617"),
            (50_000, "&HFDFFDB", "&H9E7D42", "&H514022"),
            (2_000_000, "&HD8D8FF", "&H321AAB", "&H1B0E5E"),
        ];

        let config = Config::default();
        for (price, exp_top, exp_btm, exp_user) in tiers {
            let mut pool = Pool::default();
            push_sc(
                &mut pool,
                1_000,
                "Donor",
                "第一行超长中文测试弹幕内容一定会触发自动换行机制\n第二行",
                price,
                5_000,
            );
            let out = layout_msgbox(&pool, &config);
            assert_eq!(out.rendered_count, 1);
            assert_eq!(out.events.len(), 15);
            assert!(
                out.events
                    .iter()
                    .all(|e| e.style == AssStyle::Msg && !e.is_comment)
            );

            let bodies: Vec<&str> = out.events.iter().map(raw_body).collect();
            assert!(bodies.iter().any(|b| b.contains(exp_top)));
            assert!(bodies.iter().any(|b| b.contains(exp_btm)));
            assert!(bodies.iter().any(|b| b.contains(exp_user)));
            assert!(
                bodies
                    .iter()
                    .any(|b| b.contains(&format!("SuperChat CNY {}", price / 1000)))
            );
            let body_line = bodies
                .iter()
                .find(|b| b.contains("\\c&HFFFFFF"))
                .expect("SC body line");
            assert!(body_line.matches("\\N").count() >= 2, "body={body_line}");
        }

        // Guard card rendering + fullwidth brace neutralization against override injection.
        let mut guard_pool = Pool::default();
        push_guard(
            &mut guard_pool,
            0,
            "Bad{User}",
            "总督{\\an5}",
            GuardLevel::Governor,
            // A discounted price.
            1_598_000,
            5_000,
        );
        let guard_out = layout_msgbox(&guard_pool, &config);
        assert_eq!(guard_out.rendered_count, 1);
        assert_eq!(guard_out.events.len(), 9);
        let g_bodies: Vec<&str> = guard_out.events.iter().map(raw_body).collect();
        assert!(g_bodies.iter().any(|b| b.contains("&HE5E5FF")));
        assert!(g_bodies.iter().any(|b| b.contains("&H0F0F75")));
        assert!(
            g_bodies
                .iter()
                .any(|b| b.contains("Bad\u{FF5B}User\u{FF5D}"))
        );
        assert!(
            g_bodies
                .iter()
                .any(|b| b.contains("Welcome new 总督\u{FF5B}\\an5\u{FF5D}!"))
        );
    }

    #[test]
    fn gift_active_combo_merges_and_interpolates_mid_slide() {
        let config = Config::default();
        let mut pool = Pool::default();
        // First gift enters over [1000, 1250], expires at 6000.
        push_gift(&mut pool, 1_000, Some(42), "Alice", "Rocket", 1, 10_000);
        // Second gift arrives mid-entry at 1120 -> must split entry slide & interpolate X!
        push_gift(&mut pool, 1_120, Some(42), "Alice", "Rocket", 3, 30_000);
        // Third gift arrives during static period at 3000 -> extends end to 8000, total x6.
        push_gift(&mut pool, 3_000, Some(42), "Alice", "Rocket", 2, 20_000);

        let out = layout_msgbox(&pool, &config);
        assert_eq!(out.rendered_count, 1);
        assert_eq!(out.filtered_count, 0);

        // Verify mid-slide split at 1120:
        let seg1 = out
            .events
            .iter()
            .find(|e| e.start_ms == 1_000 && e.end_ms == 1_120);
        let seg2 = out
            .events
            .iter()
            .find(|e| e.start_ms == 1_120 && e.end_ms == 1_250);
        assert!(seg1.is_some(), "expected first half of split entry slide");
        assert!(seg2.is_some(), "expected second half of split entry slide");
        assert!(raw_body(seg1.unwrap()).ends_with("Rocket x1"));
        assert!(raw_body(seg2.unwrap()).ends_with("Rocket x4"));
        assert!(raw_body(seg1.unwrap()).contains("\\move("));
        assert!(raw_body(seg2.unwrap()).contains("\\move("));
        assert!(raw_body(seg1.unwrap()).contains("\\clip("));

        // Verify static period updates from x4 to x6 at 3000 and exits at 8000..8250:
        assert!(
            out.events
                .iter()
                .any(|e| e.start_ms == 1_250 && e.end_ms == 3_000 && raw_body(e).ends_with("x4"))
        );
        assert!(
            out.events
                .iter()
                .any(|e| e.start_ms == 3_000 && e.end_ms == 8_000 && raw_body(e).ends_with("x6"))
        );
        assert!(
            out.events
                .iter()
                .any(|e| e.start_ms == 8_000 && e.end_ms == 8_250 && raw_body(e).ends_with("x6"))
        );
    }

    #[test]
    fn vertical_push_up_and_slide_down_animations_and_min_price_filter() {
        let mut config = Config::default();
        config.msgbox.gift_min_price = 5.0; // 5_000 milli-yuan minimum
        let mut pool = Pool::default();

        // Filtered cheap gift (< 5_000 milli)
        push_gift(&mut pool, 500, Some(1), "Cheap", "Star", 1, 1_000);
        // Card 1: long-lived SuperChat at t=1000..11000
        push_sc(&mut pool, 1_000, "VIP", "Hello", 50_000, 10_000);
        // Card 2: Gift at t=2000..7000 pushes Card 1 up at 2000..2250, then expires at 7000
        // causing Card 1 to slide back down at 7000..7250.
        push_gift(
            &mut pool,
            2_000,
            Some(2),
            "Bob{hack}",
            "Heart\\N",
            1,
            10_000,
        );

        let out = layout_msgbox(&pool, &config);
        assert_eq!(out.filtered_count, 1);
        assert_eq!(out.rendered_count, 2);

        // Card 1 must have a push-up move at [2000, 2250] and a slide-down move at [7000, 7250].
        assert!(
            out.events.iter().any(|e| e.start_ms == 2_000
                && e.end_ms == 2_250
                && raw_body(e).contains("\\move("))
        );
        assert!(
            out.events.iter().any(|e| e.start_ms == 7_000
                && e.end_ms == 7_250
                && raw_body(e).contains("\\move("))
        );

        // ASS injection protection on gift user and name:
        assert!(
            out.events
                .iter()
                .any(|e| raw_body(e).contains("Bob\u{FF5B}hack\u{FF5D}")
                    && raw_body(e).contains("Heart\\\u{200B}N"))
        );

        // Regression (a): Card 2 (`Lower`) expires at 7000 while equal-height Card 3 (`Newcomer`) arrives at 7000:
        // Card 1 (`Upper`, above `Lower`) has an unchanged net slot and must NOT keep a stale downward `\move`.
        let mut simul_pool = Pool::default();
        push_sc(&mut simul_pool, 1_000, "Upper", "Pinned", 50_000, 10_000); // 1000..11000 (pushed up at 2000)
        push_gift(&mut simul_pool, 2_000, Some(10), "Lower", "Rose", 1, 10_000); // 2000..7000 (below Upper)
        push_gift(
            &mut simul_pool,
            7_000,
            Some(12),
            "Newcomer",
            "Gem",
            1,
            10_000,
        ); // arrives right as Lower expires at 7000!
        let simul_out = layout_msgbox(&simul_pool, &config);
        // Upper must remain stationary (`\pos`, not `\move`) across [2250, 11000] (spanning 7000..11000)!
        let upper_at_7000 = simul_out
            .events
            .iter()
            .find(|e| raw_body(e).contains("Upper") && e.start_ms <= 7_000 && e.end_ms >= 11_000)
            .expect("Upper stays stationary across 7000..11000");
        assert!(
            raw_body(upper_at_7000).contains("\\pos("),
            "expected stationary \\pos, got {}",
            raw_body(upper_at_7000)
        );

        // Regression (b): Card A is mid-entry (t=1000..1250) when TWO cards arrive simultaneously at t=1100:
        // Card A must continue sliding from its interpolated mid-entry X (`> bx - width`), never teleporting back off-screen.
        let mut mid_pool = Pool::default();
        push_gift(
            &mut mid_pool,
            1_000,
            Some(20),
            "MidEntry",
            "Crown",
            1,
            10_000,
        );
        push_gift(&mut mid_pool, 1_100, Some(21), "Burst1", "Wing", 1, 10_000);
        push_gift(&mut mid_pool, 1_100, Some(22), "Burst2", "Halo", 1, 10_000);
        let mid_out = layout_msgbox(&mid_pool, &config);
        let mid_seg = mid_out
            .events
            .iter()
            .find(|e| raw_body(e).contains("MidEntry:") && e.start_ms == 1_100)
            .expect("MidEntry segment starting at 1100");
        // Off-screen entry X for default 20,0 width 500 is -480; at t=1100 (40% through 250ms), x1 = -280 != -480!
        assert!(
            !raw_body(mid_seg).contains("\\move(-480,"),
            "card teleported back off-screen: {}",
            raw_body(mid_seg)
        );

        // Sub-centisecond chronological ordering (`1004ms` inserted before `1001ms`):
        // `Earlier` (1001ms) is processed first and shifted above `Later` (1004ms) at the bottom slot.
        let mut sub_pool = Pool::default();
        push_gift(&mut sub_pool, 1_004, Some(31), "Later", "Star", 1, 10_000);
        push_gift(&mut sub_pool, 1_001, Some(32), "Earlier", "Moon", 1, 10_000);
        let sub_out = layout_msgbox(&sub_pool, &config);
        let earlier_static = sub_out
            .events
            .iter()
            .find(|e| raw_body(e).contains("Earlier:") && raw_body(e).contains("\\pos(20,"))
            .expect("Earlier resting segment");
        let later_static = sub_out
            .events
            .iter()
            .find(|e| raw_body(e).contains("Later:") && raw_body(e).contains("\\pos(20,"))
            .expect("Later resting segment");
        assert!(
            raw_body(earlier_static).contains("\\pos(20,992)")
                && raw_body(later_static).contains("\\pos(20,1036)"),
            "expected Earlier at y=992 and Later at bottom slot y=1036, got earlier={} later={}",
            raw_body(earlier_static),
            raw_body(later_static)
        );
    }
}
